<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { invalidateAll } from '$app/navigation';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import AssistantEcheances from '#lib/composants/echeancier/AssistantEcheances.svelte';
	import ConditionsReglement from '#lib/composants/echeancier/ConditionsReglement.svelte';
	import EcheancesTiers from '#lib/composants/echeancier/EcheancesTiers.svelte';
	import TableEcheances from '#lib/composants/echeancier/TableEcheances.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import { ROLES_SAISIE } from '#lib/contexte-dossier.ts';
	import { ROLES_CONDITIONS } from '#lib/echeancier.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let tiersChoisi = $state('');

	async function afficher(): Promise<void> {
		if (!data.contenu?.ok || tiersChoisi === '') return;
		const { cabinet, dossier } = data.contenu.valeur.contexte;
		await goto(resolve(`echeancier/?cabinet=${cabinet}&dossier=${dossier}&tiers=${tiersChoisi}`));
	}
</script>

<svelte:head>
	<title>Échéancier — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Échéancier</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="L’échéancier n’a pas pu être chargé." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Échéancier — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="echeancier"
		role={contexte.membre.role}
	/>

	<section aria-labelledby="titre-echeances">
		<h2 id="titre-echeances">Échéances d’un tiers</h2>
		<p class="aide">
			Une échéance est portée par une ligne de tiers d’une écriture validée. Le statut (échue, à
			échoir, soldée), le résiduel et le retard sont calculés par le serveur.
		</p>
		<form
			class="barre-actions"
			onsubmit={(e) => {
				e.preventDefault();
				void afficher();
			}}
		>
			<div class="champ">
				<label for="echeances-tiers">Tiers</label>
				<select id="echeances-tiers" bind:value={tiersChoisi}>
					<option value="">— Choisir un tiers —</option>
					{#each valeur.tiers as t (t.id)}
						<option value={t.id}>{t.nom}{t.actif ? '' : ' (désactivé)'}</option>
					{/each}
				</select>
			</div>
			<button class="bouton bouton-secondaire" type="submit" disabled={tiersChoisi === ''}>
				Afficher les échéances
			</button>
		</form>

		{#if valeur.cible !== null && valeur.lecture !== null}
			{#if !valeur.lecture.ok}
				<MessageErreur
					erreur={valeur.lecture.erreur}
					contexte="Les échéances n’ont pas pu être lues."
				/>
			{:else}
				{@const lue = valeur.lecture.valeur}
				{#key `${contexte.dossier}/${valeur.cible.nature}/${valeur.cible.id}`}
					{#if lue.nature === 'ecriture'}
						<h3>Écriture validée</h3>
						{@const uneEcriture = [lue.ecriture]}
						<TableEcheances
							cabinet={contexte.cabinet}
							dossier={contexte.dossier}
							regional={contexte.regional}
							ecritures={uneEcriture}
							numeros={new Map()}
							filtreTiers={null}
							noms={new Map(valeur.tiers.map((t) => [t.id as string, t.nom]))}
							peutReviser={ROLES_SAISIE.includes(contexte.membre.role)}
						/>
					{:else}
						<EcheancesTiers
							cabinet={contexte.cabinet}
							dossier={contexte.dossier}
							regional={contexte.regional}
							tiers={valeur.cible.id}
							noms={new Map(valeur.tiers.map((t) => [t.id as string, t.nom]))}
							lecture={lue.echeances}
							peutReviser={ROLES_SAISIE.includes(contexte.membre.role)}
						/>
					{/if}
				{/key}
			{/if}
		{/if}
	</section>

	<section aria-labelledby="titre-assistant">
		<h2 id="titre-assistant">Assistant d’échéances</h2>
		<AssistantEcheances
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			regional={contexte.regional}
			conditions={valeur.conditions}
		/>
	</section>

	<section aria-labelledby="titre-conditions">
		<h2 id="titre-conditions">Conditions de règlement</h2>
		<ConditionsReglement
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			regional={contexte.regional}
			conditions={valeur.conditions}
			peutParametrer={ROLES_CONDITIONS.includes(contexte.membre.role)}
			actualiser={() => invalidateAll()}
		/>
	</section>
{/if}
