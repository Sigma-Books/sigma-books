<!--
	Comptes de trésorerie du dossier (banque, caisse, portefeuille) : solde des écritures validées et
	avertissements du serveur. Les montants sont des chaînes décimales exactes, mises en forme avec le
	contexte du dossier. Le nom du compte est un texte du dossier, affiché comme texte.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { CompteTresorerie } from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import type { Regional } from '#lib/regional.ts';
	import { libelleTypeTresorerie } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import AvertissementsTresorerie from './AvertissementsTresorerie.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		comptes: readonly CompteTresorerie[];
		regional: Regional;
		/** Compte dont la fiche est ouverte. */
		choisi: Uuid | null;
	}

	let { cabinet, dossier, comptes, regional, choisi }: Props = $props();

	const lien = (id: string) =>
		resolve(`tresorerie/?cabinet=${cabinet}&dossier=${dossier}&compte=${id}`);
</script>

{#if comptes.length === 0}
	<p>
		Aucun compte de trésorerie dans ce dossier. Un compte de trésorerie associe un sous-compte du
		plan et un journal de banque, de caisse ou de portefeuille.
	</p>
{:else}
	<div class="defilement" role="region" aria-label="Comptes de trésorerie">
		<table class="table-edition">
			<caption>Comptes de trésorerie ({regional.devise})</caption>
			<thead>
				<tr>
					<th scope="col">Nom</th>
					<th scope="col">Type</th>
					<th scope="col">Compte</th>
					<th scope="col">Journal</th>
					<th scope="col" class="num">Solde</th>
					<th scope="col" class="num">Plafond</th>
					<th scope="col">État</th>
				</tr>
			</thead>
			<tbody>
				{#each comptes as c (c.id)}
					<tr aria-current={c.id === choisi ? 'true' : undefined}>
						<th scope="row">
							<a href={lien(c.id)} aria-label={`Fiche du compte de trésorerie ${c.nom}`}>
								<bdi>{c.nom}</bdi>
							</a>
						</th>
						<td>{libelleTypeTresorerie(c.type)}</td>
						<td class="mono">{c.compte.numero}</td>
						<td class="mono">{c.journal.code}</td>
						<td class="num">{afficherMontant(c.solde, regional)}</td>
						<td class="num">{c.plafond === null ? '—' : afficherMontant(c.plafond, regional)}</td>
						<td>{c.archive ? 'Archivé' : 'Actif'}</td>
					</tr>
					{#if c.avertissements.length > 0}
						<tr>
							<td colspan="7">
								<AvertissementsTresorerie
									avertissements={c.avertissements}
									{regional}
									numero={c.compte.numero}
								/>
							</td>
						</tr>
					{/if}
				{/each}
			</tbody>
		</table>
	</div>
{/if}
