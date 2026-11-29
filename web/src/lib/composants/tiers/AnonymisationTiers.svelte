<!--
	Anonymisation d'un tiers en deux étapes irréversibles (administrateur : l'interface masque, le
	serveur décide, avec ré-authentification ; ADR 0031 point 7 et amendement du 2026-11-28).
	Étape « contact » : adresses, moyens de contact, coordonnées bancaires, motif d'archivage. Étape
	« complète » : en plus le nom et les identifiants légaux, après la durée de conservation. Modèle :
	l'assistant d'effacement de Tryton (`erase_ask_form.xml:5-6`, `party/party.py:1311-1417`), seul
	moteur à en avoir un, auquel Sigma ajoute le délai (choix Sigma, ADR 0031).

	L'interface n'évalue aucune condition (archivé, solde nul, échéance ouverte, brouillon en cours,
	délai écoulé) : elle envoie la demande après une confirmation en deux temps et affiche le refus
	du serveur. Étape complète : le code du tiers (non personnel) est retapé. Les étapes déjà faites
	sont lues de la fiche (`anonymisation`) : une étape faite ne se refait pas et n'est plus proposée.
-->
<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { ActionSensible } from '#lib/action-tiers.ts';
	import {
		anonymiserTiers,
		type EtapeAnonymisation,
		type FicheTiers,
		type ResultatAnonymisation
	} from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import { executerSensible } from '#lib/reauthentification.svelte.ts';
	import { confirmationAnonymisationValide, etapesRestantes } from '#lib/tiers.ts';
	import MessagesAction from './MessagesAction.svelte';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		fiche: FicheTiers;
		onrelire: () => Promise<void>;
	}

	let { cabinet, dossier, fiche, onrelire }: Props = $props();

	const restantes = $derived(etapesRestantes(fiche.anonymisation));
	// svelte-ignore state_referenced_locally
	let etape = $state<EtapeAnonymisation>(restantes[0] ?? 'contact');
	// Une étape devenue faite (relecture de la fiche) n'est plus celle qu'on prépare.
	$effect(() => {
		const premiere = restantes[0];
		if (premiere !== undefined && !restantes.includes(etape)) etape = premiere;
	});
	let comprend = $state(false);
	let saisieCode = $state('');
	let zone = $state<HTMLElement>();
	let titreConfirmation = $state<HTMLElement>();

	const action = new ActionSensible<ResultatAnonymisation>(
		{
			executer: () => anonymiserTiers(api, cabinet, dossier, fiche.id, etape),
			executerSensible,
			actualiser: () => onrelire()
		},
		() => (vue = action.vue)
	);
	let vue = $state(action.vue);
	onMount(() => () => action.detruire());

	const valide = $derived(
		confirmationAnonymisationValide({ etape, comprend, saisieCode, code: fiche.code })
	);

	async function continuer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		comprend = false;
		saisieCode = '';
		action.preparer();
		await tick();
		titreConfirmation?.focus();
	}

	async function retourSaisie(): Promise<void> {
		action.retour();
		await tick();
		document.getElementById('titre-anonymisation')?.focus();
	}

	async function fermer(): Promise<void> {
		action.recommencer();
		await tick();
		document.getElementById('titre-anonymisation')?.focus();
	}

	async function lancer(): Promise<void> {
		if (!valide) return;
		await action.confirmer();
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-anonymisation">
	<h2 id="titre-anonymisation" tabindex="-1">Anonymisation</h2>
	<div class="message message-avertissement" role="note">
		<p><strong>Opération irréversible.</strong> {traduire('tiers.anonymisation.explication')}</p>
	</div>
	<p class="aide">{traduire('tiers.anonymisation.conditions')}</p>

	{#if fiche.anonymisation.length > 0}
		<p class="aide" role="status">
			Étapes déjà faites :
			{fiche.anonymisation
				.map((e) =>
					e === 'contact' ? 'effacement des données de contact' : 'anonymisation complète'
				)
				.join(', ')}.
		</p>
	{/if}

	<MessagesAction
		{vue}
		contexte="anonymisation"
		echec="L’anonymisation n’a pas été faite."
		reauthAnnulee={traduire('tiers.anonymisation.reauth_annulee')}
		incertaine={traduire('tiers.anonymisation.incertaine')}
		bind:zone
	/>

	{#if vue.phase === 'fait'}
		{#if vue.resultat}
			<div class="message message-succes" role="status">
				<p>
					Étape « {vue.resultat.etape === 'contact' ? 'contact' : 'complète'} » faite pour
					{vue.resultat.anonymises.length} tiers (ce tiers et ceux fusionnés dans lui, selon ce que le
					serveur a traité). La fiche a été relue.
				</p>
			</div>
		{/if}
		<button type="button" class="bouton bouton-secondaire" onclick={fermer}> Fermer </button>
	{:else if vue.phase === 'confirmation'}
		<div class="message message-erreur" role="alert">
			<p id="titre-confirmation-anonymisation" tabindex="-1" bind:this={titreConfirmation}>
				<strong>
					Confirmer l’anonymisation, étape « {etape === 'contact' ? 'contact' : 'complète'} » (irréversible).
				</strong>
			</p>
			<p>
				{traduire(
					etape === 'contact'
						? 'tiers.anonymisation.contact.effet'
						: 'tiers.anonymisation.complete.effet'
				)}
			</p>
		</div>
		<div class="champ choix-confirmation">
			<label class="choix-ligne">
				<input type="checkbox" bind:checked={comprend} />
				{traduire('tiers.anonymisation.irreversible')}
			</label>
		</div>
		{#if etape === 'complete'}
			<div class="champ">
				<label for="anonymisation-code">
					Pour confirmer, saisissez le code du tiers ({fiche.code})
				</label>
				<input
					id="anonymisation-code"
					type="text"
					autocomplete="off"
					autocapitalize="off"
					spellcheck="false"
					bind:value={saisieCode}
				/>
			</div>
		{/if}
		<div class="barre-actions">
			<button type="button" class="bouton" disabled={!valide || vue.enCours} onclick={lancer}>
				{vue.enCours ? 'Anonymisation…' : 'Anonymiser définitivement'}
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={vue.enCours}
				onclick={retourSaisie}
			>
				Annuler
			</button>
		</div>
	{:else if restantes.length === 0}
		<p class="aide">Toutes les étapes d’anonymisation de ce tiers sont faites.</p>
	{:else}
		<form onsubmit={continuer}>
			<fieldset class="groupe">
				<legend>Étape à faire</legend>
				<div class="choix">
					{#each restantes as e (e)}
						<label>
							<input type="radio" name="etape-anonymisation" value={e} bind:group={etape} />
							{e === 'contact' ? 'Effacement des données de contact' : 'Anonymisation complète'}
						</label>
					{/each}
				</div>
				<p class="aide">
					{traduire(
						etape === 'contact'
							? 'tiers.anonymisation.contact.effet'
							: 'tiers.anonymisation.complete.effet'
					)}
				</p>
			</fieldset>
			<button type="submit" class="bouton bouton-secondaire">Continuer</button>
		</form>
	{/if}
</section>

<style>
	.choix-ligne {
		display: inline-flex;
		align-items: flex-start;
		gap: var(--espace-2);
		font-weight: 400;
	}
</style>
